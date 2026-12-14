//! Thread route rendering helper composing `TeamCollabStrip`, `ThreadCanvas`,
//! `MultiProviderComposer`, and the collapsible `InspectorShell`.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, App, Context, IntoElement, ParentElement, SharedString, Styled, div, px};
use orbyn_contracts::{
    ExplorerChange, ExplorerEntryKind, ExplorerTree, FileEntry, IssueList, IssueStateCategory,
    LimitsOverview, Project, PullList, SkillPackStatus, SkillProfile, UsageReport,
};
use orbyn_native_ui::{OrbynThemeContext, TeamCollabStrip, ToastTone, to_gpui_hsla};

use crate::crew::TeamSetupState;
use crate::secondary::{
    CiStatus, ItemKind, ItemStatus, PlanMeter, PrIssueItem, ProviderUsageRow, PrsIssuesView,
    ScopeTag, SkillEntry, SkillsMemoryView, UsageView,
};
use crate::shell::daemon::{LiveSnapshot, ShellAction};
use crate::shell::render::team_setup_to_crew_profile;
use crate::shell::{AppRoute, OrbynShellState, OrbynShellView};
use crate::thread::{
    ApprovalState, InspectorShell, InspectorTab, MultiProviderComposer, OpenFileTarget,
    ThreadCanvas, parse_safe_file_target,
};
use crate::workbench::explorer::{ExplorerNode, GitStatusBadge};

impl OrbynShellView {
    pub(crate) fn render_thread_workspace(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let t = theme.tokens.typography;

        let has_selected_thread = self.state.sidebar.selected_thread_id.is_some();
        let messages = if has_selected_thread {
            self.state.thread_messages.clone()
        } else {
            Vec::new()
        };
        let approvals = if has_selected_thread {
            self.state.thread_approvals.clone()
        } else {
            Vec::new()
        };

        let pending_approvals = approvals
            .iter()
            .filter(|a| a.state == ApprovalState::Pending)
            .count();

        let entity_strip = cx.entity().downgrade();
        let collab_strip = TeamCollabStrip::new("shell-team-collab-strip")
            .members(self.state.collab_members.clone())
            .handoffs(self.state.handoff_arcs.clone())
            .pending_approvals(pending_approvals)
            .on_select(Rc::new(move |member_id, _window, app: &mut App| {
                let member = member_id.to_owned();
                let _ = entity_strip.update(app, |view, cx| {
                    view.state.navigate(AppRoute::Crew);
                    view.state
                        .push_toast(ToastTone::Info, format!("Peeking {member} in Living Crew"));
                    cx.notify();
                });
            }));

        let entity_open_file = cx.entity().downgrade();
        let entity_approval = cx.entity().downgrade();
        let canvas = ThreadCanvas::new("shell-thread-canvas")
            .messages(messages)
            .approvals(approvals)
            .on_open_file(Rc::new(
                move |target: &OpenFileTarget, _window, app: &mut App| {
                    let target = target.clone();
                    let _ = entity_open_file.update(app, |view, cx| {
                        view.request_open_file_target(&target, cx);
                    });
                },
            ))
            .on_approval(Rc::new(
                move |id: &str, approved: bool, _w, app: &mut App| {
                    let id_owned = id.to_owned();
                    let _ = entity_approval.update(app, |view, cx| {
                        view.resolve_approval(&id_owned, approved, cx);
                    });
                },
            ));

        let entity_menu = cx.entity().downgrade();
        let entity_model = cx.entity().downgrade();
        let entity_effort = cx.entity().downgrade();
        let entity_send = cx.entity().downgrade();
        let entity_stop = cx.entity().downgrade();
        let composer = MultiProviderComposer::new("shell-composer", self.state.composer.clone())
            .input_state(self.composer_input.clone())
            .on_toggle_model_menu(Rc::new(move |open, _w, app: &mut App| {
                let _ = entity_menu.update(app, |view, cx| {
                    view.state.composer.model_menu_open = open;
                    cx.notify();
                });
            }))
            .on_select_model(Rc::new(move |provider, model_id, _w, app: &mut App| {
                let mid = model_id.clone();
                let _ = entity_model.update(app, |view, cx| {
                    view.state.composer.select_model(provider, mid);
                    cx.notify();
                });
            }))
            .on_select_effort(Rc::new(move |effort, _w, app: &mut App| {
                let _ = entity_effort.update(app, |view, cx| {
                    view.state.composer.set_effort(effort);
                    cx.notify();
                });
            }))
            .on_send(Rc::new(move |_w, app: &mut App| {
                let _ = entity_send.update(app, |view, cx| {
                    view.submit_composer(cx);
                });
            }))
            .on_stop(Rc::new(move |_w, app: &mut App| {
                let _ = entity_stop.update(app, |view, cx| {
                    view.cancel_active_turn(cx);
                });
            }));

        let entity_insp_mode = cx.entity().downgrade();
        let entity_insp_tab = cx.entity().downgrade();
        let entity_insp_toggle = cx.entity().downgrade();
        let inspector_summary = match self.state.inspector.tab {
            InspectorTab::Changes => format!(
                "{} modified file(s) staged in Workbench",
                self.state.workbench.diff_viewer.files.len()
            ),
            InspectorTab::Memory => "Project memory & active skills indexed".to_owned(),
            InspectorTab::Plan => {
                let progress = self.state.session_plan.progress();
                format!(
                    "Session plan rev {} · {}/{} steps complete",
                    self.state.session_plan.state.revision, progress.completed, progress.total
                )
            }
        };
        let inspector = InspectorShell::new(self.state.inspector)
            .on_mode_change(move |mode, _w, app: &mut App| {
                let _ = entity_insp_mode.update(app, |view, cx| {
                    view.state.set_workspace_mode(mode);
                    cx.notify();
                });
            })
            .on_tab_change(move |tab, _w, app: &mut App| {
                let _ = entity_insp_tab.update(app, |view, cx| {
                    view.state.inspector.set_tab(tab);
                    cx.notify();
                });
            })
            .on_toggle(move |open, _w, app: &mut App| {
                let _ = entity_insp_toggle.update(app, |view, cx| {
                    let rm = view.state.reduce_motion;
                    view.state.inspector.set_open(open, rm);
                    cx.notify();
                });
            })
            .child(
                div()
                    .text_size(px(t.meta))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(inspector_summary),
            );

        let main_col = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(collab_strip)
            .child(div().flex_1().min_h_0().w_full().child(canvas))
            .child(composer);

        div()
            .size_full()
            .flex()
            .flex_row()
            .min_w_0()
            .min_h_0()
            .child(main_col)
            .child(inspector)
            .into_any_element()
    }

    /// Selects a thread in the sidebar and loads/subscribes to it when connected to `orbynd`.
    pub(crate) fn select_thread(&mut self, thread_id: SharedString, cx: &mut Context<Self>) {
        self.state.select_sidebar_thread(thread_id.clone());
        if self.state.connection.is_connected() && self.live_thread_ids.contains(thread_id.as_ref())
        {
            let tid = thread_id.to_string();
            self.dispatch_action(ShellAction::LoadThread {
                thread_id: tid.clone(),
            });
            self.dispatch_action(ShellAction::SubscribeThread { thread_id: tid });
        }
        cx.notify();
    }

    /// Submits the active composer input via `SendTurn` or `CreateThread` (or appends offline).
    pub(crate) fn submit_composer(&mut self, cx: &mut Context<Self>) {
        let raw = self.composer_input.read(cx).text().to_owned();
        let trimmed = if raw.trim().is_empty() {
            self.state.composer.draft.trim().to_owned()
        } else {
            raw.trim().to_owned()
        };
        if trimmed.is_empty() && self.state.composer.attachments.is_empty() {
            return;
        }
        self.composer_input.update(cx, |input, cx| input.clear(cx));
        self.state.composer.draft = SharedString::default();

        if self.state.connection.is_connected() {
            if let Some(tid) = self
                .state
                .sidebar
                .selected_thread_id
                .clone()
                .filter(|id| self.live_thread_ids.contains(id.as_ref()))
            {
                self.send_prompt_to_thread(tid.as_ref(), trimmed);
            } else {
                self.pending_prompt = Some(trimmed);
                let project_id = self
                    .state
                    .sidebar
                    .projects
                    .first()
                    .map(|p| p.id.to_string())
                    .unwrap_or_default();
                self.state.composer.streaming = true;
                self.dispatch_action(ShellAction::CreateThread {
                    project_id,
                    title: None,
                    provider_id: self.state.composer.provider.id().to_owned(),
                    model_id: Some(self.state.composer.model_id.to_string()),
                    effort: Some(self.state.composer.effort.id().to_owned()),
                });
            }
        } else {
            self.push_user_message(&trimmed);
            self.state.composer.attachments.clear();
        }
        cx.notify();
    }

    /// Cancels the active turn when connected and resets streaming state.
    pub(crate) fn cancel_active_turn(&mut self, cx: &mut Context<Self>) {
        self.state.composer.streaming = false;
        if self.state.connection.is_connected()
            && let Some(tid) = self.state.sidebar.selected_thread_id.clone()
        {
            let run_id = self.active_run_id.take();
            self.dispatch_action(ShellAction::CancelTurn {
                thread_id: tid.to_string(),
                run_id,
            });
        }
        cx.notify();
    }

    /// Resolves an approval card locally and dispatches `ResolveApproval` to `orbynd`.
    pub(crate) fn resolve_approval(&mut self, id: &str, approved: bool, cx: &mut Context<Self>) {
        let decided = self
            .state
            .thread_approvals
            .iter_mut()
            .find(|a| a.id.as_ref() == id)
            .and_then(|c| c.apply_decision(approved).then(|| c.title.clone()));
        if self.state.connection.is_connected() {
            self.dispatch_action(ShellAction::ResolveApproval {
                request_id: id.to_owned(),
                approved,
                remember: false,
                feedback: None,
            });
        } else if let Some(title) = decided {
            let (verb, tone) = if approved {
                ("Approved", ToastTone::Success)
            } else {
                ("Denied", ToastTone::Warning)
            };
            self.state.push_toast(tone, format!("{verb}: {title}"));
        }
        cx.notify();
    }

    /// Opens a validated `path:line` target, fetching live file content from `orbynd` when connected.
    pub(crate) fn request_open_file_target(
        &mut self,
        target: &OpenFileTarget,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(valid) = parse_safe_file_target(target.display_label().as_ref()) else {
            self.state.push_toast(
                ToastTone::Warning,
                format!("Rejected unsafe file target: {}", target.display_label()),
            );
            cx.notify();
            return false;
        };
        if self.state.connection.is_connected() {
            let path = valid.path.to_string();
            self.pending_jump = Some((path.clone(), valid.line));
            self.dispatch_action(ShellAction::ReadFile {
                thread_id: self
                    .state
                    .sidebar
                    .selected_thread_id
                    .as_ref()
                    .map(|s| s.to_string()),
                project_id: self
                    .state
                    .sidebar
                    .projects
                    .first()
                    .map(|p| p.id.to_string()),
                worktree_id: None,
                path,
            });
        }
        self.open_file_target(&valid, cx)
    }

    /// Persists Team Setup changes to `orbynd` when connected, or updates local state offline.
    pub(crate) fn save_crew_setup(&mut self, setup: &TeamSetupState, cx: &mut Context<Self>) {
        self.state.team_setup = setup.clone();
        self.state.crew_hub.sync_from_team_setup(setup);
        if self.state.connection.is_connected() {
            let pid = self
                .state
                .sidebar
                .projects
                .first()
                .map(|p| p.id.to_string())
                .unwrap_or_else(|| "default".into());
            let profile = team_setup_to_crew_profile(&pid, setup);
            self.dispatch_action(ShellAction::SaveCrewSetup {
                project_id: pid,
                profile: Box::new(profile),
            });
        } else {
            self.state
                .push_toast(ToastTone::Success, "Crew setup applied locally");
        }
        cx.notify();
    }

    pub(crate) fn sync_secondary_views_from_snapshot(
        &mut self,
        snap: &LiveSnapshot,
        cx: &mut Context<Self>,
    ) {
        let prs = map_prs_and_issues(snap.pulls.as_ref(), snap.issues.as_ref(), &snap.projects);
        if !prs.is_empty() {
            self.prs_issues_view.update(cx, |v, cx| {
                *v = PrsIssuesView::new(prs);
                cx.notify();
            });
        }
        let (meters, rows) = map_usage_and_limits(snap.usage.as_ref(), snap.limits.as_ref());
        if !meters.is_empty() || !rows.is_empty() {
            self.usage_view.update(cx, |v, cx| {
                let m = if meters.is_empty() {
                    v.meters().to_vec()
                } else {
                    meters
                };
                let r = if rows.is_empty() {
                    v.providers().to_vec()
                } else {
                    rows
                };
                let b = v.desktop_budget();
                *v = UsageView::new(m, r, b);
                cx.notify();
            });
        }
        let skills = map_skills_and_profiles(snap.skills_status.as_ref(), &snap.skill_profiles);
        if !skills.is_empty() {
            self.skills_memory_view.update(cx, |v, cx| {
                *v = SkillsMemoryView::new(skills, Vec::new());
                cx.notify();
            });
        }
        if let Some(p) = snap.crew_profiles.values().next()
            && !p.roster.is_empty()
        {
            let synced = self.state.team_setup.clone();
            self.crew_view.update(cx, |c, cx| {
                c.team_setup = synced;
                c.hub.sync_from_team_setup(&c.team_setup);
                cx.notify();
            });
        }
    }
}

pub(crate) fn map_prs_and_issues(
    pulls: Option<&PullList>,
    issues: Option<&IssueList>,
    projects: &[Project],
) -> Vec<PrIssueItem> {
    let names: HashMap<&str, &str> = projects
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();
    let mut items = Vec::new();
    for e in pulls.into_iter().flat_map(|l| &l.pulls) {
        let pr = &e.pull;
        let status = if pr.draft {
            ItemStatus::Draft
        } else {
            match pr.state.to_ascii_lowercase().as_str() {
                "merged" => ItemStatus::Merged,
                "closed" => ItemStatus::Closed,
                _ => ItemStatus::Open,
            }
        };
        let ci = pr.checks_state.as_deref().and_then(|s| match s {
            "pass" => Some(CiStatus::Passing),
            "fail" => Some(CiStatus::Failing),
            "pending" => Some(CiStatus::Pending),
            _ => None,
        });
        items.push(PrIssueItem {
            id: format!("pr-{}-{}", e.project_id, pr.number),
            number: pr.number as u32,
            kind: ItemKind::PullRequest,
            title: pr.title.clone(),
            repo: names
                .get(e.project_id.as_str())
                .copied()
                .unwrap_or(&e.project_id)
                .to_owned(),
            branch: Some(pr.head.clone()),
            author: pr.author.clone().unwrap_or_else(|| "unknown".into()),
            status,
            ci,
            updated_ago: pr.updated_at.clone().unwrap_or_else(|| "recent".into()),
            summary: format!("{} -> {} ({})", pr.head, pr.base, pr.url),
            thread_id: None,
        });
    }
    for issue in issues.into_iter().flat_map(|l| &l.issues) {
        let status = match issue.state.category {
            IssueStateCategory::Open => ItemStatus::Open,
            IssueStateCategory::Closed => ItemStatus::Closed,
        };
        items.push(PrIssueItem {
            id: format!("issue-{}-{}", issue.scope, issue.key),
            number: issue.key.parse::<u32>().unwrap_or(0),
            kind: ItemKind::Issue,
            title: issue.title.clone(),
            repo: issue.scope.clone(),
            branch: None,
            author: issue
                .author
                .as_ref()
                .map(|a| a.login.clone())
                .unwrap_or_else(|| "unknown".into()),
            status,
            ci: None,
            updated_ago: issue.updated_at.clone(),
            summary: issue.url.clone(),
            thread_id: None,
        });
    }
    items
}

pub(crate) fn map_usage_and_limits(
    usage: Option<&UsageReport>,
    limits: Option<&LimitsOverview>,
) -> (Vec<PlanMeter>, Vec<ProviderUsageRow>) {
    let meters = limits
        .into_iter()
        .flat_map(|l| &l.pooled)
        .map(|w| PlanMeter {
            label: w.label.clone(),
            plan_tier: w.engines.join(", "),
            used: w.used_percent.clamp(0.0, 100.0),
            limit: 100.0,
            resets_label: w
                .resets_at
                .clone()
                .unwrap_or_else(|| "Rolling window".into()),
        })
        .collect();
    let rows = usage
        .into_iter()
        .flat_map(|r| &r.engines)
        .flat_map(|eng| {
            eng.models.iter().map(move |m| ProviderUsageRow {
                provider: eng.engine.clone(),
                model: m.model.clone(),
                input_tokens: m.input_tokens,
                output_tokens: m.output_tokens,
                cost_usd: m.estimated_cost.unwrap_or(0.0),
            })
        })
        .collect();
    (meters, rows)
}

pub(crate) fn map_skills_and_profiles(
    status: Option<&SkillPackStatus>,
    profiles: &[SkillProfile],
) -> Vec<SkillEntry> {
    let mut out: Vec<SkillEntry> = status
        .into_iter()
        .flat_map(|pack| {
            let src = pack
                .source
                .clone()
                .unwrap_or_else(|| format!("pack {}", pack.version));
            pack.skills.iter().map(move |s| SkillEntry {
                id: format!("skill-{}", s.name),
                name: s.name.clone(),
                scope: if s.category.eq_ignore_ascii_case("project") {
                    ScopeTag::Project
                } else {
                    ScopeTag::Global
                },
                source: src.clone(),
                enabled: s.enabled,
                description: s.description.clone(),
            })
        })
        .collect();
    if out.is_empty() {
        out.extend(profiles.iter().map(|p| SkillEntry {
            id: format!("profile-{}", p.id),
            name: p.name.clone(),
            scope: ScopeTag::Project,
            source: "orbynd profile".into(),
            enabled: true,
            description: p.skills.join(", "),
        }));
    }
    out
}

pub(crate) fn apply_explorer_loaded(
    state: &mut OrbynShellState,
    thread_entries: &[FileEntry],
    tree: Option<&ExplorerTree>,
) -> Vec<ExplorerNode> {
    let nodes: Vec<ExplorerNode> = if let Some(t) = tree {
        t.entries
            .iter()
            .map(|e| {
                let mut node = match e.kind {
                    ExplorerEntryKind::Directory => ExplorerNode::folder(&e.path, &e.name),
                    ExplorerEntryKind::File | ExplorerEntryKind::Symlink => {
                        ExplorerNode::file(&e.path, &e.name)
                    }
                };
                if let Some(ch) = e.change {
                    node = node.with_badge(match ch {
                        ExplorerChange::Modified | ExplorerChange::Renamed => {
                            GitStatusBadge::Modified
                        }
                        ExplorerChange::Added => GitStatusBadge::Added,
                        ExplorerChange::Deleted | ExplorerChange::Conflicted => {
                            GitStatusBadge::Deleted
                        }
                        ExplorerChange::Untracked => GitStatusBadge::Untracked,
                    });
                }
                node
            })
            .collect()
    } else {
        thread_entries
            .iter()
            .map(|e| {
                if e.is_dir {
                    ExplorerNode::folder(&e.path, &e.name)
                } else {
                    ExplorerNode::file(&e.path, &e.name)
                }
            })
            .collect()
    };
    if !nodes.is_empty() {
        state.workbench.explorer.roots = nodes.clone();
    }
    nodes
}
