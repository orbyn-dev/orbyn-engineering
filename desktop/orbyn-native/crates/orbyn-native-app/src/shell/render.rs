//! GPUI [`Render`] implementation for [`OrbynShellView`] composing the unified titlebar,
//! 9-route navigation sidebar, active route workspace, Command Palette, and ToastStack overlays.

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{
    CommandPalette, OrbynThemeContext, SegmentOption, SegmentedControl, Toast, ToastStack,
    to_gpui_hsla,
};

use crate::shell::{
    AppRoute, ConnectionState, DismissOverlay, OrbynShellView, ToggleCommandPalette,
};
use crate::thread::WorkspaceMode;

const NAV_SIDEBAR_WIDTH_PX: f32 = 204.0;

fn titlebar_chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    bg: orbyn_native_theme::RgbaColor,
    fg: orbyn_native_theme::RgbaColor,
    border: Option<orbyn_native_theme::RgbaColor>,
    theme: &OrbynThemeContext,
) -> gpui::Stateful<gpui::Div> {
    let mut el = div()
        .id(id.into())
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(bg))
        .text_size(px(theme.tokens.typography.caption))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .child(label.into());
    if let Some(bd) = border {
        el = el.border_1().border_color(to_gpui_hsla(bd));
    }
    el
}

impl OrbynShellView {
    fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let (c, t, r) = (
            theme.tokens.colors,
            theme.tokens.typography,
            theme.tokens.radii,
        );

        let pill_dot = match &self.state.connection {
            ConnectionState::Connected { .. } => c.success,
            ConnectionState::Connecting => c.warning,
            ConnectionState::Disconnected { .. } => c.danger,
        };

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

        let mut theme_buttons = div().flex().items_center().gap(px(3.0));
        for mode in ThemeMode::ALL {
            let active = self.state.theme_mode == mode;
            let (bg, fg) = if active {
                (c.accent, c.on_accent)
            } else {
                (c.hover, c.ink_muted)
            };
            theme_buttons = theme_buttons.child(
                titlebar_chip(
                    format!("titlebar-theme-{}", mode.id()),
                    mode.label(),
                    bg,
                    fg,
                    None,
                    &theme,
                )
                .on_click(cx.listener(move |view, _ev, _w, cx| {
                    view.apply_theme_mode(mode, cx);
                })),
            );
        }

        let motion_active = self.state.reduce_motion;
        let (m_bg, m_fg, m_lbl) = if motion_active {
            (c.active, c.ink, "Motion: Off")
        } else {
            (c.hover, c.ink_muted, "Motion: On")
        };
        let motion_btn = titlebar_chip(
            "titlebar-reduce-motion",
            m_lbl,
            m_bg,
            m_fg,
            Some(c.border),
            &theme,
        )
        .on_click(cx.listener(|view, _ev, _w, cx| {
            let next = !view.state.reduce_motion;
            view.apply_reduce_motion(next, cx);
        }));

        let palette_shortcut = self.platform_info.format_shortcut("K");
        let palette_btn = titlebar_chip(
            "titlebar-command-palette",
            format!("Commands  {palette_shortcut}"),
            c.elevated,
            c.ink,
            Some(c.border_strong),
            &theme,
        )
        .on_click(cx.listener(|view, _ev, window, cx| {
            view.state.toggle_command_palette();
            if view.state.command_palette_open {
                window.focus(&view.focus_handle, cx);
            }
            cx.notify();
        }));

        div()
            .h(px(self.chrome_metrics.titlebar_height_px))
            .w_full()
            .pl(px(self.chrome_metrics.leading_inset_px))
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
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(9.0))
                            .rounded(px(r.pill))
                            .bg(to_gpui_hsla(c.bot.build)),
                    )
                    .child(
                        div()
                            .text_size(px(t.body))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_gpui_hsla(c.ink))
                            .child("Orbyn Native"),
                    )
                    .child(mode_toggle),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(palette_btn)
                    .child(theme_buttons)
                    .child(motion_btn)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(r.pill))
                            .bg(to_gpui_hsla(c.hover))
                            .border_1()
                            .border_color(to_gpui_hsla(c.border))
                            .child(
                                div()
                                    .size(px(7.0))
                                    .rounded(px(r.pill))
                                    .bg(to_gpui_hsla(pill_dot)),
                            )
                            .child(
                                div()
                                    .text_size(px(t.caption))
                                    .text_color(to_gpui_hsla(c.ink_muted))
                                    .child(self.state.connection.status_label()),
                            ),
                    )
                    .child(
                        div()
                            .id("titlebar-reconnect-btn")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(r.sm))
                            .bg(to_gpui_hsla(c.elevated))
                            .border_1()
                            .border_color(to_gpui_hsla(c.border_strong))
                            .text_size(px(t.caption))
                            .text_color(to_gpui_hsla(c.ink))
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _ev, _w, cx| {
                                view.reconnect(cx);
                            }))
                            .child("Reconnect"),
                    ),
            )
    }

    fn render_nav_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx).clone();
        let c = theme.tokens.colors;
        let t = theme.tokens.typography;
        let r = theme.tokens.radii;

        let mut nav_list = div()
            .flex_1()
            .w_full()
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(3.0));

        for route in AppRoute::ALL {
            let active = self.state.route == route;
            let bg = if active { c.active } else { c.surface };
            let fg = if active { c.ink } else { c.ink_muted };
            let hover_bg = to_gpui_hsla(c.hover);

            nav_list = nav_list.child(
                div()
                    .id(SharedString::from(format!("nav-route-{}", route.id())))
                    .w_full()
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(r.sm))
                    .bg(to_gpui_hsla(bg))
                    .hover(move |s| s.bg(hover_bg))
                    .text_size(px(t.meta))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(to_gpui_hsla(fg))
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _ev, _w, cx| {
                        view.state.navigate(route);
                        cx.notify();
                    }))
                    .child(route.label()),
            );
        }

        div()
            .w(px(NAV_SIDEBAR_WIDTH_PX))
            .h_full()
            .flex_shrink_0()
            .bg(to_gpui_hsla(c.surface))
            .border_r_1()
            .border_color(to_gpui_hsla(c.border))
            .flex()
            .flex_col()
            .justify_between()
            .child(nav_list)
            .child(
                div()
                    .w_full()
                    .p(px(10.0))
                    .border_t_1()
                    .border_color(to_gpui_hsla(c.border))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(t.micro))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_gpui_hsla(c.ink))
                            .child("orbynd daemon"),
                    )
                    .child(
                        div()
                            .text_size(px(t.micro))
                            .text_color(to_gpui_hsla(c.ink_muted))
                            .child(self.state.connection.detail_summary()),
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

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = OrbynThemeContext::read(cx);
        let c = theme.tokens.colors;
        let status = format!(
            "OS: {}  •  Backdrop: {}  •  Route: {}  •  Mode: {}  •  Theme: {}  •  Shortcut: {}",
            self.platform_info.os_name,
            self.chrome_metrics.backdrop.label(),
            self.state.route.label(),
            self.state.workspace_mode.label(),
            theme.mode.label(),
            self.platform_info.format_shortcut("K"),
        );

        div()
            .h(px(26.0))
            .w_full()
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_between()
            .bg(to_gpui_hsla(c.surface))
            .border_t_1()
            .border_color(to_gpui_hsla(c.border))
            .text_size(px(theme.tokens.typography.caption))
            .text_color(to_gpui_hsla(c.ink_muted))
            .child(status)
            .child(format!("orbyn-native-app {}", env!("CARGO_PKG_VERSION")))
    }
}

impl Render for OrbynShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = OrbynThemeContext::read(cx).tokens.colors;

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
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .child(self.render_nav_sidebar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(self.render_active_route(cx)),
                    ),
            )
            .child(self.render_footer(cx));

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
