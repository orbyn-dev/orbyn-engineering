//! Live `orbynd` state hydration, SSE stream delta application, and inbound event handling
//! wiring [`OrbynShellView`] to [`super::daemon::spawn_live_daemon_worker`].

use std::collections::BTreeMap;

use gpui::Context;
use orbyn_contracts::{
    AgUiEvent, Approval, ApprovalState as WireApprovalState, ExplorerFile, ExplorerFileKind,
    FileContent, RunState, Thread as WireThread,
};
use orbyn_native_client::sse::StreamEvent;
use orbyn_native_ui::{ProviderKind, ToastTone};

use crate::shell::daemon::{
    ConnectionState, LiveDaemonEvent, LiveSnapshot, ShellAction, ThreadHydration,
};
use crate::shell::render::map_crew_profile_to_team_setup;
use crate::shell::render_thread::apply_explorer_loaded;
use crate::shell::{OrbynShellState, OrbynShellView};
use crate::thread::{
    ApprovalCard, MessageBlock, MessageRole, ModelOption, OpenFileTarget, ProjectGroup,
    SidebarThreadItem, ThreadMessage, ThreadStatus, extract_file_targets,
};

pub(crate) fn map_ui_provider(engine_id: &str) -> ProviderKind {
    match engine_id.trim().to_ascii_lowercase().as_str() {
        "claude" | "anthropic" => ProviderKind::Claude,
        "codex" | "openai" => ProviderKind::Codex,
        "gemini" | "gemini-cli" => ProviderKind::Gemini,
        "deepseek" => ProviderKind::DeepSeek,
        "cursor" => ProviderKind::Cursor,
        "opencode" => ProviderKind::OpenCode,
        "ollama" => ProviderKind::Ollama,
        "lmstudio" | "lm-studio" => ProviderKind::LmStudio,
        "openrouter" => ProviderKind::OpenRouter,
        _ => ProviderKind::Custom,
    }
}

fn wire_thread_to_sidebar_item(t: &WireThread) -> SidebarThreadItem {
    let run_state = t.active_run.as_ref().map(|r| r.state).or(t.last_run_state);
    let status = match run_state {
        Some(RunState::Admitted | RunState::Starting | RunState::Running) => ThreadStatus::Working,
        Some(RunState::AwaitingApproval) => ThreadStatus::Waiting,
        Some(RunState::Completed) => ThreadStatus::Done,
        Some(RunState::Failed | RunState::Interrupted) => ThreadStatus::Failed,
        _ => ThreadStatus::Idle,
    };
    let title = if t.title.trim().is_empty() {
        "Untitled thread"
    } else {
        &t.title
    };
    SidebarThreadItem {
        id: t.id.clone().into(),
        title: title.to_owned().into(),
        status,
        settled: t.lifecycle.as_ref().is_some_and(|l| l.settled_at.is_some()),
        unread: t.lifecycle.as_ref().is_some_and(|l| l.unread),
    }
}

fn map_approval_card(a: &Approval) -> ApprovalCard {
    let detail = if a.detail.is_null() {
        a.summary.as_str()
    } else {
        &a.detail.to_string()
    };
    let mut card = ApprovalCard::new(&a.id, &a.summary, detail);
    match a.state {
        WireApprovalState::Allowed => {
            let _ = card.apply_decision(true);
        }
        WireApprovalState::Denied | WireApprovalState::Expired => {
            let _ = card.apply_decision(false);
        }
        WireApprovalState::Pending => {}
    }
    card
}

/// Hydrates a [`LiveSnapshot`] from `orbynd` into [`OrbynShellState`], preserving offline demo
/// data when the snapshot carries no real projects or threads.
pub fn hydrate_snapshot_into_state(state: &mut OrbynShellState, snapshot: &LiveSnapshot) {
    if !snapshot.projects.is_empty() || !snapshot.threads.is_empty() {
        let mut by_project: BTreeMap<String, Vec<SidebarThreadItem>> = BTreeMap::new();
        for t in &snapshot.threads {
            by_project
                .entry(t.project_id.clone())
                .or_default()
                .push(wire_thread_to_sidebar_item(t));
        }
        let mut groups: Vec<ProjectGroup> = snapshot
            .projects
            .iter()
            .map(|p| ProjectGroup {
                id: p.id.clone().into(),
                name: p.name.clone().into(),
                threads: by_project.remove(&p.id).unwrap_or_default(),
            })
            .collect();
        for (pid, threads) in by_project {
            let name = if pid.is_empty() {
                "Workspace".into()
            } else {
                pid.clone().into()
            };
            groups.push(ProjectGroup {
                id: pid.into(),
                name,
                threads,
            });
        }
        let prev = state.sidebar.selected_thread_id.clone();
        state.sidebar.projects = groups;
        let kept = prev.as_ref().is_some_and(|sel| {
            state
                .sidebar
                .projects
                .iter()
                .any(|g| g.threads.iter().any(|t| &t.id == sel))
        });
        if !kept {
            state.sidebar.selected_thread_id = state
                .sidebar
                .projects
                .iter()
                .find_map(|g| g.threads.first().map(|t| t.id.clone()));
        }
    }

    if !snapshot.model_catalog.entries.is_empty() {
        state.composer.catalog = snapshot
            .model_catalog
            .entries
            .iter()
            .map(|e| ModelOption {
                provider: map_ui_provider(&e.engine_id),
                model_id: e.model.id.clone().into(),
                label: if e.model.label.trim().is_empty() {
                    e.model.id.clone().into()
                } else {
                    e.model.label.clone().into()
                },
            })
            .collect();
        let has_sel = state.composer.catalog.iter().any(|m| {
            m.provider == state.composer.provider && m.model_id == state.composer.model_id
        });
        if !has_sel && let Some(first) = state.composer.catalog.first().cloned() {
            state.composer.select_model(first.provider, first.model_id);
        }
    }

    if !snapshot.pending_approvals.is_empty() {
        state.thread_approvals = snapshot
            .pending_approvals
            .iter()
            .map(map_approval_card)
            .collect();
    }

    if let Some(profile) = snapshot.crew_profiles.values().next()
        && !profile.roster.is_empty()
    {
        map_crew_profile_to_team_setup(profile, &mut state.team_setup);
        state.crew_hub.sync_from_team_setup(&state.team_setup);
    }
}

/// Hydrates a [`ThreadHydration`] payload into [`OrbynShellState`], returning any combined
/// unified diff text so [`WorkbenchView`] can also be synchronized.
pub fn apply_thread_loaded(state: &mut OrbynShellState, data: &ThreadHydration) -> Option<String> {
    state.thread_messages = data
        .messages
        .iter()
        .map(|msg| {
            let role = match msg.role.to_ascii_lowercase().as_str() {
                "user" => MessageRole::User,
                "system" => MessageRole::System,
                _ => MessageRole::Assistant,
            };
            let mut blocks = vec![MessageBlock::Paragraph(msg.text.clone().into())];
            blocks.extend(
                extract_file_targets(&msg.text)
                    .into_iter()
                    .map(MessageBlock::FileReference),
            );
            ThreadMessage {
                id: msg.message_id.clone().into(),
                role,
                blocks,
                attachments: Vec::new(),
                streaming: false,
            }
        })
        .collect();
    if let Some(plan) = &data.session_plan {
        state.session_plan.apply_plan_state(plan.clone());
    }
    let combined: String = data
        .diff
        .iter()
        .map(|d| d.patch.as_str())
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !combined.is_empty() {
        state.workbench.diff_viewer.set_diff_text(&combined);
        return Some(combined);
    }
    None
}

/// Appends a live streaming text/reasoning delta into the matching assistant message in
/// [`OrbynShellState::thread_messages`], creating the streaming message if not yet present.
pub fn apply_stream_delta(
    state: &mut OrbynShellState,
    thread_id: &str,
    message_id: &str,
    delta: &str,
    _is_reasoning: bool,
) -> bool {
    if delta.is_empty() || state.sidebar.selected_thread_id.as_deref() != Some(thread_id) {
        return false;
    }
    if let Some(existing) = state
        .thread_messages
        .iter_mut()
        .find(|m| m.id.as_ref() == message_id)
    {
        existing.streaming = true;
        if let Some(MessageBlock::Paragraph(text)) = existing.blocks.last_mut() {
            let mut updated = text.to_string();
            updated.push_str(delta);
            *text = updated.into();
        } else {
            existing
                .blocks
                .push(MessageBlock::Paragraph(delta.to_owned().into()));
        }
    } else {
        state.thread_messages.push(ThreadMessage {
            id: message_id.to_owned().into(),
            role: MessageRole::Assistant,
            blocks: vec![MessageBlock::Paragraph(delta.to_owned().into())],
            attachments: Vec::new(),
            streaming: true,
        });
    }
    state.composer.streaming = true;
    true
}

/// Registers loaded file content into [`OrbynShellState::workbench`] and opens it at `pending_line`.
pub fn apply_file_loaded(
    state: &mut OrbynShellState,
    path: &str,
    content: Option<&FileContent>,
    explorer_file: Option<&ExplorerFile>,
    pending_line: Option<u32>,
) -> Option<(OpenFileTarget, String)> {
    let source = if let Some(fc) = content {
        if fc.binary {
            format!("// Binary file ({} bytes): {path}\n", fc.size)
        } else if fc.truncated {
            format!("// Truncated file ({} bytes): {path}\n", fc.size)
        } else {
            fc.content.clone()
        }
    } else {
        let ef = explorer_file?;
        match ef.kind {
            ExplorerFileKind::Text => ef.content.clone(),
            ExplorerFileKind::Binary => format!("// Binary file ({} bytes): {path}\n", ef.size),
            ExplorerFileKind::TooLarge => {
                format!("// File too large ({} bytes): {path}\n", ef.size)
            }
        }
    };
    state.workbench.register_file_source(path, source);
    state.open_file_target_resolved(&OpenFileTarget {
        path: path.to_owned().into(),
        line: pending_line,
    })
}

impl OrbynShellView {
    pub(crate) fn dispatch_action(&self, action: ShellAction) -> bool {
        self.daemon_handle
            .as_ref()
            .is_some_and(|h| h.send(action).is_ok())
    }

    pub(crate) fn handle_live_daemon_event(
        &mut self,
        event: LiveDaemonEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            LiveDaemonEvent::Connected { endpoint, info } => {
                let version = info.version.clone();
                self.state.connection = ConnectionState::Connected {
                    endpoint,
                    info,
                    sse_events: 0,
                    last_event: None,
                };
                self.state.offline_banner_dismissed = false;
                self.state
                    .push_toast(ToastTone::Success, format!("Connected to orbynd {version}"));
            }
            LiveDaemonEvent::Disconnected { reason } => {
                self.state.connection = ConnectionState::Disconnected { reason };
                self.finish_streaming();
                self.pending_prompt = None;
                self.pending_jump = None;
                self.live_thread_ids.clear();
            }
            LiveDaemonEvent::Hydrated { snapshot } => {
                self.live_thread_ids = snapshot.threads.iter().map(|t| t.id.clone()).collect();
                hydrate_snapshot_into_state(&mut self.state, &snapshot);
                self.sync_secondary_views_from_snapshot(&snapshot, cx);
                if let Some(tid) = self
                    .state
                    .sidebar
                    .selected_thread_id
                    .as_deref()
                    .filter(|id| self.live_thread_ids.contains(*id))
                    .map(str::to_owned)
                {
                    self.dispatch_action(ShellAction::LoadThread {
                        thread_id: tid.clone(),
                    });
                    self.dispatch_action(ShellAction::SubscribeThread { thread_id: tid });
                }
            }
            LiveDaemonEvent::ThreadLoaded { data } => {
                if !self.is_selected_thread(&data.thread_id) {
                    return;
                }
                let combined_diff = apply_thread_loaded(&mut self.state, &data);
                if let Some(plan) = data.session_plan {
                    self.crew_view.update(cx, |crew, cx| {
                        crew.session_plan.apply_plan_state(plan);
                        cx.notify();
                    });
                }
                if let Some(diff_text) = combined_diff {
                    self.workbench_view.update(cx, |wb, cx| {
                        wb.diff_viewer.update(cx, |dv, cx| {
                            dv.state.set_diff_text(&diff_text);
                            cx.notify();
                        });
                        cx.notify();
                    });
                }
            }
            LiveDaemonEvent::ThreadCreated { thread } => {
                let item = wire_thread_to_sidebar_item(&thread);
                let tid = thread.id.clone();
                self.live_thread_ids.insert(tid.clone());
                if let Some(g) = self
                    .state
                    .sidebar
                    .projects
                    .iter_mut()
                    .find(|g| g.id.as_ref() == thread.project_id)
                {
                    g.threads.insert(0, item);
                } else {
                    let name = if thread.project_id.is_empty() {
                        "Workspace".into()
                    } else {
                        thread.project_id.clone().into()
                    };
                    self.state.sidebar.projects.insert(
                        0,
                        ProjectGroup {
                            id: thread.project_id.clone().into(),
                            name,
                            threads: vec![item],
                        },
                    );
                }
                self.state.select_sidebar_thread(tid.clone());
                self.state.thread_messages.clear();
                self.dispatch_action(ShellAction::SubscribeThread {
                    thread_id: tid.clone(),
                });
                if let Some(prompt) = self.pending_prompt.take() {
                    self.send_prompt_to_thread(&tid, prompt);
                }
            }
            LiveDaemonEvent::TurnStarted { thread_id, run } => {
                if self.is_selected_thread(&thread_id) {
                    self.active_run_id = Some(run.id);
                    self.state.composer.streaming = true;
                }
            }
            LiveDaemonEvent::TurnCancelled { thread_id, .. } => {
                if self.is_selected_thread(&thread_id) {
                    self.finish_streaming();
                }
                self.state.push_toast(ToastTone::Info, "Run cancelled");
            }
            LiveDaemonEvent::ApprovalResolved { approval } => {
                let ok = matches!(approval.state, WireApprovalState::Allowed);
                if let Some(card) = self
                    .state
                    .thread_approvals
                    .iter_mut()
                    .find(|a| a.id.as_ref() == approval.id)
                {
                    let _ = card.apply_decision(ok);
                }
                let (verb, tone) = if ok {
                    ("Approved", ToastTone::Success)
                } else {
                    ("Denied", ToastTone::Warning)
                };
                self.state
                    .push_toast(tone, format!("{verb}: {}", approval.summary));
            }
            LiveDaemonEvent::ExplorerLoaded {
                thread_entries,
                tree,
                ..
            } => {
                let nodes = apply_explorer_loaded(&mut self.state, &thread_entries, tree.as_ref());
                if !nodes.is_empty() {
                    self.workbench_view.update(cx, |wb, cx| {
                        wb.explorer.update(cx, |ex, cx| {
                            ex.state_mut().roots = nodes;
                            cx.notify();
                        });
                        cx.notify();
                    });
                }
            }
            LiveDaemonEvent::FileLoaded {
                path,
                content,
                explorer_file,
            } => {
                let line = if self.pending_jump.as_ref().is_some_and(|(p, _)| p == &path) {
                    self.pending_jump.take().and_then(|(_, ln)| ln)
                } else {
                    None
                };
                if let Some((res, src)) = apply_file_loaded(
                    &mut self.state,
                    &path,
                    content.as_ref(),
                    explorer_file.as_ref(),
                    line,
                ) {
                    let spec = res.display_label();
                    self.workbench_view.update(cx, |wb, cx| {
                        wb.register_file_source(res.path.as_ref(), &src);
                        if res.line.is_none() || !wb.open_jump_target(spec.as_ref(), &src, cx) {
                            wb.open_file(res.path.as_ref(), &src, cx);
                        }
                    });
                }
            }
            LiveDaemonEvent::CrewSetupSaved { profile, .. } => {
                map_crew_profile_to_team_setup(&profile, &mut self.state.team_setup);
                self.state
                    .crew_hub
                    .sync_from_team_setup(&self.state.team_setup);
                let synced = self.state.team_setup.clone();
                self.crew_view.update(cx, |c, cx| {
                    c.team_setup = synced;
                    c.hub.sync_from_team_setup(&c.team_setup);
                    cx.notify();
                });
                self.state
                    .push_toast(ToastTone::Success, "Crew setup saved");
            }
            LiveDaemonEvent::StreamDelta {
                thread_id,
                message_id,
                delta,
                is_reasoning,
                ..
            } => {
                apply_stream_delta(
                    &mut self.state,
                    &thread_id,
                    &message_id,
                    &delta,
                    is_reasoning,
                );
            }
            LiveDaemonEvent::StreamEvent { event } => {
                let label = match event.as_ref() {
                    StreamEvent::Hello(_) => "hello",
                    StreamEvent::Control(_) => "control",
                    StreamEvent::Thread { event: ev, .. } => {
                        if matches!(
                            ev.event,
                            AgUiEvent::RunFinished { .. } | AgUiEvent::RunError { .. }
                        ) && self.is_selected_thread(&ev.thread_id)
                        {
                            self.finish_streaming();
                        }
                        "thread"
                    }
                    StreamEvent::CrewChannel { .. } => "crew-channel",
                    _ => "stream",
                };
                if let ConnectionState::Connected {
                    sse_events,
                    last_event,
                    ..
                } = &mut self.state.connection
                {
                    *sse_events += 1;
                    *last_event = Some(label.to_owned());
                }
            }
            LiveDaemonEvent::ActionFailed { action, error } => {
                if action == "CreateThread" {
                    self.pending_prompt = None;
                }
                if matches!(action.as_str(), "SendTurn" | "CancelTurn" | "CreateThread") {
                    self.state.composer.streaming = false;
                }
                self.state
                    .push_toast(ToastTone::Error, format!("{action} failed: {error}"));
            }
        }
    }

    fn is_selected_thread(&self, thread_id: &str) -> bool {
        self.state.sidebar.selected_thread_id.as_deref() == Some(thread_id)
    }

    fn finish_streaming(&mut self) {
        self.active_run_id = None;
        self.state.composer.streaming = false;
        for msg in &mut self.state.thread_messages {
            msg.streaming = false;
        }
    }

    pub(crate) fn send_prompt_to_thread(&mut self, thread_id: &str, text: String) {
        self.push_user_message(&text);
        self.state.composer.streaming = true;
        let attachment_ids = self
            .state
            .composer
            .attachments
            .iter()
            .map(|a| a.id.to_string())
            .collect();
        self.state.composer.attachments.clear();
        self.dispatch_action(ShellAction::SendTurn {
            thread_id: thread_id.to_owned(),
            text,
            provider_id: Some(self.state.composer.provider.id().to_owned()),
            model_id: Some(self.state.composer.model_id.to_string()),
            effort: Some(self.state.composer.effort.id().to_owned()),
            attachment_ids,
        });
    }

    pub(crate) fn push_user_message(&mut self, text: &str) {
        let id = format!("msg-user-{}", self.state.thread_messages.len() + 1);
        self.state.thread_messages.push(ThreadMessage {
            id: id.into(),
            role: MessageRole::User,
            blocks: vec![MessageBlock::Paragraph(text.to_owned().into())],
            attachments: Vec::new(),
            streaming: false,
        });
    }
}
