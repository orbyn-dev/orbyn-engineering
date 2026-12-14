//! GPUI [`Render`] implementation for [`OrbynShellView`] composing the calm native titlebar,
//! 244px vibrancy [`SidebarView`], inline offline banner, active route canvas, Command Palette,
//! and ToastStack overlays.

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    px,
};
use orbyn_native_ui::{
    CommandPalette, OrbynThemeContext, SegmentOption, SegmentedControl, Toast, ToastStack,
    to_gpui_hsla,
};

use crate::shell::{
    AppRoute, ConnectionState, DismissOverlay, OrbynShellState, OrbynShellView,
    ToggleCommandPalette,
};
use crate::thread::{SidebarNavItem, SidebarState, SidebarView, WorkspaceMode};

/// Returns a [`SidebarState`] synchronized with the active [`AppRoute`] so secondary routes
/// never leave `Crew` or a thread row falsely highlighted.
pub(crate) fn synced_sidebar_state(state: &OrbynShellState) -> SidebarState {
    let mut sidebar = state.sidebar.clone();
    match state.route {
        AppRoute::Crew => {
            sidebar.active_nav = SidebarNavItem::Crew;
        }
        AppRoute::PrsIssues => {
            if !matches!(
                sidebar.active_nav,
                SidebarNavItem::PullRequests | SidebarNavItem::Issues
            ) {
                sidebar.active_nav = SidebarNavItem::PullRequests;
            }
        }
        AppRoute::Settings
        | AppRoute::Onboarding
        | AppRoute::Usage
        | AppRoute::SkillsMemory
        | AppRoute::TrayPopover => {
            sidebar.active_nav = SidebarNavItem::Workspace;
            sidebar.selected_thread_id = None;
        }
        AppRoute::Thread | AppRoute::Workbench => {
            sidebar.active_nav = SidebarNavItem::Workspace;
        }
    }
    sidebar
}

fn titlebar_control(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    enabled: bool,
    active: bool,
    theme: &OrbynThemeContext,
) -> Stateful<Div> {
    let c = theme.tokens.colors;
    let r = theme.tokens.radii;
    let t = theme.tokens.typography;
    let fg = if !enabled {
        c.border_strong
    } else if active {
        c.ink
    } else {
        c.ink_muted
    };
    let hover_bg = to_gpui_hsla(c.hover);

    let mut el = div()
        .id(id.into())
        .h(px(24.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(r.sm))
        .text_size(px(t.meta))
        .text_color(to_gpui_hsla(fg))
        .child(label.into());

    if active {
        el = el.bg(to_gpui_hsla(c.active));
    }
    if enabled {
        el = el.cursor_pointer().hover(move |s| s.bg(hover_bg));
    }
    el
}

impl OrbynShellView {
    fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let (c, t) = (theme.tokens.colors, theme.tokens.typography);

        let mode_options: Vec<SegmentOption> = WorkspaceMode::ALL
            .into_iter()
            .map(|m| SegmentOption::new(m.id(), m.label()))
            .collect();
        let entity_for_mode = cx.entity().downgrade();
        let mode_toggle = SegmentedControl::new(
            "titlebar-workspace-mode",
            mode_options,
            self.state.workspace_mode.id(),
        )
        .on_select(move |selected, _window, app: &mut App| {
            if let Some(mode) = WorkspaceMode::from_id(selected.as_ref()) {
                let _ = entity_for_mode.update(app, |view, cx| {
                    view.state.set_workspace_mode(mode);
                    cx.notify();
                });
            }
        });

        let sidebar_btn = titlebar_control(
            "titlebar-toggle-sidebar",
            "◧",
            true,
            self.state.sidebar_open,
            &theme,
        )
        .on_click(cx.listener(|view, _ev, _w, cx| {
            view.state.toggle_sidebar();
            cx.notify();
        }));

        let back_btn = titlebar_control(
            "titlebar-nav-back",
            "‹",
            self.state.can_go_back(),
            false,
            &theme,
        )
        .on_click(cx.listener(|view, _ev, _w, cx| {
            if view.state.go_back() {
                cx.notify();
            }
        }));

        let forward_btn = titlebar_control(
            "titlebar-nav-forward",
            "›",
            self.state.can_go_forward(),
            false,
            &theme,
        )
        .on_click(cx.listener(|view, _ev, _w, cx| {
            if view.state.go_forward() {
                cx.notify();
            }
        }));

        let (context_primary, context_secondary) = self.state.active_titlebar_context();
        let breadcrumb = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pl(px(4.0))
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(t.meta))
                    .text_color(to_gpui_hsla(c.ink_muted))
                    .child(context_primary),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(t.meta))
                    .text_color(to_gpui_hsla(c.border_strong))
                    .child("/"),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(t.meta))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.ink))
                    .child(context_secondary),
            );

        div()
            .h(px(self.chrome_metrics.titlebar_height_px))
            .w_full()
            .pr(px(12.0 + self.chrome_metrics.trailing_caption_width_px))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .bg(to_gpui_hsla(c.surface))
            .border_b_1()
            .border_color(to_gpui_hsla(c.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(self.chrome_metrics.leading_inset_px))
                            .flex_shrink_0(),
                    )
                    .child(sidebar_btn)
                    .child(back_btn)
                    .child(forward_btn)
                    .child(breadcrumb),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(mode_toggle),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> SidebarView {
        let entity_qj = cx.entity().downgrade();
        let entity_new_thread = cx.entity().downgrade();
        let entity_nav = cx.entity().downgrade();
        let entity_filter = cx.entity().downgrade();
        let entity_thread = cx.entity().downgrade();
        let entity_settled = cx.entity().downgrade();
        let entity_settings = cx.entity().downgrade();

        SidebarView::new(synced_sidebar_state(&self.state))
            .on_quick_jump(move |_ev, window, app: &mut App| {
                let _ = entity_qj.update(app, |view, cx| {
                    view.state.command_palette_open = true;
                    view.state.command_query.clear();
                    view.state.command_selected_index = 0;
                    window.focus(&view.focus_handle, cx);
                    cx.notify();
                });
            })
            .on_new_thread(move |_ev, window, app: &mut App| {
                let _ = entity_new_thread.update(app, |view, cx| {
                    view.state.start_new_thread();
                    view.composer_input.update(cx, |input, cx| input.clear(cx));
                    window.focus(&view.focus_handle, cx);
                    cx.notify();
                });
            })
            .on_select_nav(move |item, _window, app: &mut App| {
                let _ = entity_nav.update(app, |view, cx| {
                    view.state.select_sidebar_nav(item);
                    cx.notify();
                });
            })
            .on_filter_change(move |filter, _window, app: &mut App| {
                let _ = entity_filter.update(app, |view, cx| {
                    view.state.sidebar.set_filter(filter);
                    cx.notify();
                });
            })
            .on_select_thread(move |id, _window, app: &mut App| {
                let thread_id = id.clone();
                let _ = entity_thread.update(app, |view, cx| {
                    view.select_thread(thread_id, cx);
                });
            })
            .on_toggle_settled(move |open, _window, app: &mut App| {
                let _ = entity_settled.update(app, |view, cx| {
                    view.state.sidebar.settled_open = open;
                    cx.notify();
                });
            })
            .on_open_settings(move |_ev, _window, app: &mut App| {
                let _ = entity_settings.update(app, |view, cx| {
                    view.state.navigate(AppRoute::Settings);
                    cx.notify();
                });
            })
    }

    fn render_offline_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.state.offline_banner_dismissed {
            return None;
        }
        let ConnectionState::Disconnected { .. } = &self.state.connection else {
            return None;
        };

        let theme = OrbynThemeContext::read(cx).clone();
        let (c, t, r) = (
            theme.tokens.colors,
            theme.tokens.typography,
            theme.tokens.radii,
        );
        let hover_bg = to_gpui_hsla(c.hover);

        Some(
            div()
                .w_full()
                .px(px(14.0))
                .py(px(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .bg(to_gpui_hsla(c.surface))
                .border_b_1()
                .border_color(to_gpui_hsla(c.border))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .size(px(6.0))
                                .flex_shrink_0()
                                .rounded(px(r.pill))
                                .bg(to_gpui_hsla(c.warning)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(t.caption))
                                .text_color(to_gpui_hsla(c.ink_muted))
                                .child("Offline — orbynd daemon not connected"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("offline-banner-reconnect")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(r.sm))
                                .hover(move |s| s.bg(hover_bg))
                                .text_size(px(t.caption))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_gpui_hsla(c.accent))
                                .cursor_pointer()
                                .on_click(cx.listener(|view, _ev, _w, cx| {
                                    view.reconnect(cx);
                                }))
                                .child("Reconnect"),
                        )
                        .child(
                            div()
                                .id("offline-banner-dismiss")
                                .px(px(5.0))
                                .py(px(2.0))
                                .rounded(px(r.sm))
                                .hover(move |s| s.bg(hover_bg))
                                .text_size(px(t.caption))
                                .text_color(to_gpui_hsla(c.ink_muted))
                                .cursor_pointer()
                                .on_click(cx.listener(|view, _ev, _w, cx| {
                                    view.state.dismiss_offline_banner();
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                ),
        )
    }

    fn render_active_route(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.state.route {
            AppRoute::Thread => self.render_thread_workspace(cx),
            AppRoute::Crew => self.crew_view.clone().into_any_element(),
            AppRoute::Workbench => self.workbench_view.clone().into_any_element(),
            AppRoute::PrsIssues => self.prs_issues_view.clone().into_any_element(),
            AppRoute::Usage => self.usage_view.clone().into_any_element(),
            AppRoute::SkillsMemory => self.skills_memory_view.clone().into_any_element(),
            AppRoute::Settings => self.settings_view.clone().into_any_element(),
            AppRoute::Onboarding => self.onboarding_view.clone().into_any_element(),
            AppRoute::TrayPopover => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .child(self.tray_popover_view.clone())
                .into_any_element(),
        }
    }
}

impl Render for OrbynShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = OrbynThemeContext::read(cx).tokens.colors;

        let mut body = div().flex_1().min_h_0().w_full().flex().flex_row();
        if self.state.sidebar_open {
            body = body.child(self.render_sidebar(cx));
        }

        let mut main_area = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden();
        if let Some(banner) = self.render_offline_banner(cx) {
            main_area = main_area.child(banner);
        }
        main_area = main_area.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(self.render_active_route(cx)),
        );
        body = body.child(main_area);

        let mut root = div()
            .id("orbyn-shell-root")
            .relative()
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context("OrbynShell")
            .on_action(cx.listener(|view, _: &ToggleCommandPalette, window, cx| {
                view.state.toggle_command_palette();
                if view.state.command_palette_open {
                    window.focus(&view.focus_handle, cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &DismissOverlay, _w, cx| {
                if view.state.command_palette_open {
                    view.state.command_palette_open = false;
                    view.state.command_query.clear();
                    view.state.command_selected_index = 0;
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|view, ev: &KeyDownEvent, _w, cx| {
                view.handle_key_down(ev, cx);
            }))
            .flex()
            .flex_col()
            .font_family(self.ui_font_family.clone())
            .bg(to_gpui_hsla(c.canvas))
            .text_color(to_gpui_hsla(c.ink))
            .child(self.render_titlebar(cx))
            .child(body);

        if !self.state.toasts.is_empty() {
            let entity = cx.entity().downgrade();
            let toast_elements: Vec<Toast> = self
                .state
                .toasts
                .iter()
                .map(|toast| {
                    let entity = entity.clone();
                    let toast_id = toast.id.clone();
                    Toast::new(toast.id.clone(), toast.tone, toast.message.clone()).on_dismiss(
                        move |_ev, _w, app: &mut App| {
                            let _ = entity.update(app, |view, cx| {
                                view.state.dismiss_toast(toast_id.as_ref());
                                cx.notify();
                            });
                        },
                    )
                })
                .collect();
            root = root.child(ToastStack::new(toast_elements));
        }

        if self.state.command_palette_open {
            let entity_select = cx.entity().downgrade();
            let entity_dismiss = cx.entity().downgrade();
            let palette = CommandPalette::new(
                self.state.command_query.clone(),
                self.state.command_items.clone(),
            )
            .selected_index(self.state.command_selected_index)
            .on_select(move |cmd_id, _w, app: &mut App| {
                let id = cmd_id.clone();
                let _ = entity_select.update(app, |view, cx| {
                    view.execute_command(id.as_ref(), cx);
                });
            })
            .on_dismiss(move |_ev, _w, app: &mut App| {
                let _ = entity_dismiss.update(app, |view, cx| {
                    view.state.command_palette_open = false;
                    view.state.command_query.clear();
                    view.state.command_selected_index = 0;
                    cx.notify();
                });
            });
            root = root.child(palette);
        }

        root
    }
}

/// Maps a persisted [`orbyn_contracts::ProjectCrewProfile`] into [`crate::crew::TeamSetupState`].
pub(crate) fn map_crew_profile_to_team_setup(
    profile: &orbyn_contracts::ProjectCrewProfile,
    setup: &mut crate::crew::TeamSetupState,
) {
    use crate::crew::{CrewRole, EffortLevel as CrewEffort, ProviderKind as CrewProviderKind};
    use orbyn_contracts::{BotEffort, CrewBotRole};

    setup.max_parallel_bots = profile.max_parallel_bots.clamp(1, 8) as u8;
    if !profile.checks.is_empty() {
        setup.checks_before_closing = profile.checks.clone();
    }
    for bot in &profile.roster {
        let role = CrewRole::from_bot_id(&bot.id).unwrap_or(match bot.role {
            CrewBotRole::Builder => CrewRole::Builder,
            CrewBotRole::Reviewer => CrewRole::Reviewer,
            CrewBotRole::Researcher => CrewRole::Researcher,
            _ => CrewRole::Chief,
        });
        let slot = &mut setup.bots[role.index()];
        slot.enabled = bot.enabled;
        slot.provider = CrewProviderKind::from_label(&bot.provider);
        if !bot.model.is_empty() {
            slot.model_id = bot.model.clone();
        }
        slot.effort = match bot.effort {
            BotEffort::Low => CrewEffort::Low,
            BotEffort::Medium | BotEffort::Default => CrewEffort::Medium,
            BotEffort::High | BotEffort::ExtraHigh => CrewEffort::High,
            BotEffort::Max => CrewEffort::Max,
        };
        slot.isolated_worktree = bot.worktree_isolated;
    }
}

/// Converts the native [`crate::crew::TeamSetupState`] back into a wire [`orbyn_contracts::ProjectCrewProfile`].
pub(crate) fn team_setup_to_crew_profile(
    project_id: &str,
    setup: &crate::crew::TeamSetupState,
) -> orbyn_contracts::ProjectCrewProfile {
    use crate::crew::{CrewRole, EffortLevel as CrewEffort};
    use orbyn_contracts::{
        BotEffort, BotFaceShape, CrewBotConfig, CrewBotRole, ProjectCrewProfile,
        ProjectCrewProfileState,
    };

    let mut profile = ProjectCrewProfile::unconfigured(project_id);
    profile.state = ProjectCrewProfileState::Ready;
    profile.max_parallel_bots = u32::from(setup.max_parallel_bots);
    profile.checks = setup.checks_before_closing.clone();
    profile.roster = setup
        .bots
        .iter()
        .map(|b| CrewBotConfig {
            id: b.role.id().into(),
            name: b.role.label().into(),
            role: match b.role {
                CrewRole::Chief => CrewBotRole::Architect,
                CrewRole::Builder => CrewBotRole::Builder,
                CrewRole::Reviewer => CrewBotRole::Reviewer,
                CrewRole::Researcher => CrewBotRole::Researcher,
            },
            face_shape: BotFaceShape::Squircle,
            face_color: String::new(),
            provider: b.provider.label().to_ascii_lowercase(),
            model: b.model_id.clone(),
            effort: match b.effort {
                CrewEffort::Low => BotEffort::Low,
                CrewEffort::Medium => BotEffort::Medium,
                CrewEffort::High => BotEffort::High,
                CrewEffort::Max => BotEffort::Max,
            },
            worktree_isolated: b.isolated_worktree,
            enabled: b.enabled,
        })
        .collect();
    profile
}
